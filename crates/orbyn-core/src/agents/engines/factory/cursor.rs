//! Compiled `DriverFactory` for the Cursor engine family (`orbyn.engine.cursor`).

use std::collections::HashSet;
use std::sync::Arc;

use orbyn_contracts::ProviderInstance;

use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext};
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::{EngineDriver, InstanceEnv};
use crate::agents::engines::known::{KnownEngine, known_engine};
use crate::error::Result;

pub const CURSOR_FACTORY_ID: &str = "orbyn.engine.cursor";
pub const CURSOR_FAMILY: &str = "cursor";

#[derive(Clone, Copy, Debug, Default)]
pub struct CursorDriverFactory;

fn default_program(known: &KnownEngine) -> String {
    let first = known.programs.first().copied();
    first.unwrap_or("cursor-agent").to_owned()
}

fn wrap_if_hosted(
    ctx: &DriverFactoryContext<'_>,
    rust: Arc<dyn EngineDriver>,
    prog: String,
    id: Option<String>,
) -> Arc<dyn EngineDriver> {
    match ctx.host.filter(|h| h.runs_on_host(CURSOR_FAMILY)) {
        Some(hub) => hub.wrap_cursor(rust, prog, id),
        None => rust,
    }
}

impl DriverFactory for CursorDriverFactory {
    fn id(&self) -> &'static str {
        CURSOR_FACTORY_ID
    }
    fn family(&self) -> &'static str {
        CURSOR_FAMILY
    }
    fn include_in_base_listing(
        &self,
        ctx: &DriverFactoryContext<'_>,
        overridden: bool,
        custom_ids: &HashSet<String>,
        is_installed: &mut dyn FnMut(&KnownEngine) -> bool,
    ) -> bool {
        let allowed = ctx
            .config
            .known_engine_ids
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == CURSOR_FAMILY));
        let Some(known) = known_engine(CURSOR_FAMILY).filter(|_| allowed) else {
            return false;
        };
        if ctx.host.is_some_and(|h| h.runs_on_host(CURSOR_FAMILY)) {
            return true;
        }
        (is_installed(known) || overridden) && !custom_ids.contains(CURSOR_FAMILY)
    }
    fn build_base(
        &self,
        ctx: &DriverFactoryContext<'_>,
        prog: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let Some(known) = known_engine(CURSOR_FAMILY) else {
            return Ok(None);
        };
        let custom = prog.map_or_else(|| known.as_custom(), |p| known.as_custom_for(p));
        let bin = prog.map_or_else(|| default_program(known), str::to_owned);
        let rust: Arc<dyn EngineDriver> = Arc::new(AcpDriver::known(custom, known));
        Ok(Some(wrap_if_hosted(ctx, rust, bin, None)))
    }
    fn build_instance(
        &self,
        ctx: &DriverFactoryContext<'_>,
        inst: &ProviderInstance,
        prog: Option<&str>,
        env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let Some(known) = known_engine(CURSOR_FAMILY) else {
            return Ok(None);
        };
        let bin = prog
            .map(str::to_owned)
            .or_else(|| inst.program.clone())
            .unwrap_or_else(|| default_program(known));
        let mut custom = known.as_custom_for(&bin);
        custom.id.clone_from(&inst.id);
        custom.name = inst.name.clone().unwrap_or(custom.name);
        custom.args.extend(inst.args.iter().cloned());
        custom.args.extend(inst.launch_args.iter().cloned());
        let mut acp = AcpDriver::known(custom, known);
        if !env.plain.is_empty() {
            acp = acp.with_launch_env(env.plain.clone());
        }
        if !env.secrets.is_empty() {
            acp = acp.with_launch_secrets(env.secrets.clone());
        }
        let id = Some(inst.id.clone());
        Ok(Some(wrap_if_hosted(ctx, Arc::new(acp), bin, id)))
    }
}

pub(super) fn register(builder: &mut DriverFactoryBuilder) -> Result<()> {
    builder.register(Arc::new(CursorDriverFactory))?;
    Ok(())
}
