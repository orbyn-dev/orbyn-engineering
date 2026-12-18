//! Compiled `DriverFactory` for the native Codex engine family (`orbyn.engine.codex`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbyn_contracts::ProviderInstance;

use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext, EngineConfig};
use crate::agents::driver::codex::CodexDriver;
use crate::agents::driver::{EngineDriver, InstanceEnv};
use crate::error::Result;

pub const CODEX_FACTORY_ID: &str = "orbyn.engine.codex";
pub const CODEX_FAMILY: &str = "codex";

/// Compiled driver factory for the native Codex engine and its named provider instances.
#[derive(Clone, Copy, Debug, Default)]
pub struct CodexDriverFactory;

fn data_dir(config: &EngineConfig) -> Option<PathBuf> {
    config
        .cache_dir
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

fn build_codex(ctx: &DriverFactoryContext<'_>, program_override: Option<&str>) -> CodexDriver {
    let program = program_override
        .unwrap_or(&ctx.config.codex_program)
        .to_owned();
    CodexDriver::new(program, ctx.config.codex_sandbox.clone()).with_data_dir(data_dir(ctx.config))
}

impl DriverFactory for CodexDriverFactory {
    fn id(&self) -> &'static str {
        CODEX_FACTORY_ID
    }

    fn family(&self) -> &'static str {
        CODEX_FAMILY
    }

    fn build_base(
        &self,
        ctx: &DriverFactoryContext<'_>,
        program_override: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        Ok(Some(Arc::new(build_codex(ctx, program_override))))
    }

    fn build_instance(
        &self,
        ctx: &DriverFactoryContext<'_>,
        instance: &ProviderInstance,
        program_override: Option<&str>,
        launch_env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let base = build_codex(ctx, program_override);
        if program_override.is_some() {
            let mut plain = instance.clone();
            plain.program = None;
            Ok(base.instance_with_env(&plain, launch_env.clone()))
        } else {
            Ok(base.instance_with_env(instance, launch_env.clone()))
        }
    }
}

pub(super) fn register(builder: &mut DriverFactoryBuilder) -> Result<()> {
    builder.register(Arc::new(CodexDriverFactory))?;
    Ok(())
}
