//! Compiled `DriverFactory` instances for the 20 remaining `KNOWN_ENGINES` families.

use std::{collections::HashSet, sync::Arc};

use orbyn_contracts::{CustomEngine, ProviderInstance};

use super::custom::build_driver;
use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext};
use crate::agents::driver::{EngineDriver, InstanceEnv, acp::AcpDriver};
use crate::agents::engines::known::{KNOWN_ENGINES, KnownEngine};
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
        let unshadowed = !custom_ids.contains(kid);
        ok && unshadowed && (is_installed(self.known) || overridden)
    }
    fn build_base(
        &self,
        ctx: &DriverFactoryContext<'_>,
        prog: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        if !is_available(ctx, self.known) {
            return Ok(None);
        }
        let eng = prog.map_or_else(|| self.known.as_custom(), |p| self.known.as_custom_for(p));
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

#[cfg(test)]
mod tests {
    use orbyn_contracts::AuthState;

    use super::*;
    use crate::agents::engines::EngineConfig;
    use crate::agents::engines::known::known_engine;
    use crate::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
    use crate::host::terminal::TerminalManager;
    use crate::store::Store;
    use crate::testing::TempDir;

    #[tokio::test]
    async fn known_acp_deepseek_instance_passes_env_and_bound_secrets() {
        let dir = TempDir::new();
        #[cfg(unix)]
        let capture = dir.path().join("env.capture");
        let program = dir
            .path()
            .join(if cfg!(windows) { "dsh.exe" } else { "dsh" });
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(
                &program,
                format!(
                    "#!/bin/sh\nprintf '%s|%s|%s|%s' \"$DEEPSEEK_API_KEY\" \"$PLAIN_SETTING\" \"$DSH_TELEMETRY_DISABLED\" \"$DSH_PERMISSION_MODE\" > '{}'\nexit 0\n",
                    capture.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(not(unix))]
        {
            // Windows test builds do not spawn the shell script; probe still checks credentials.
            std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        }
        let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
        let cfg = EngineConfig {
            cache_dir: Some(dir.path().join("data").join("model-cache")),
            ..Default::default()
        };
        let terms = Arc::new(TerminalManager::default());
        let http = reqwest::Client::new();
        let ctx = DriverFactoryContext {
            config: &cfg,
            host: None,
            terminals: &terms,
            http: &http,
            store: &store,
            credentials: Credentials::new(Arc::new(MemoryBackend::default()), DEV_SERVICE),
        };
        let factory = KnownAcpDriverFactory {
            id: "orbyn.engine.deepseek",
            known: known_engine("deepseek").unwrap(),
        };
        let inst = ProviderInstance {
            id: "deepseek:work".into(),
            name: Some("DeepSeek Work".into()),
            driver: "deepseek".into(),
            ..Default::default()
        };
        let env = InstanceEnv {
            plain: vec![
                ("PLAIN_SETTING".into(), "from-instance".into()),
                ("DSH_PERMISSION_MODE".into(), "danger-full-access".into()),
            ],
            secrets: vec![("DEEPSEEK_API_KEY".into(), "sk-bound-inst".into())],
        };
        let inst = ProviderInstance {
            program: Some(program.to_string_lossy().into_owned()),
            ..inst
        };
        let driver = factory
            .build_instance(&ctx, &inst, None, &env)
            .unwrap()
            .unwrap();
        assert_eq!(driver.probe().await.auth, Some(AuthState::LoggedIn));

        #[cfg(unix)]
        {
            use crate::agents::driver::{RunKind, RunSpec};
            use orbyn_contracts::PermissionMode;
            use std::collections::BTreeMap;
            let run_dir = dir.path().join("run");
            std::fs::create_dir_all(&run_dir).unwrap();
            let spec = RunSpec {
                run_id: "r-ds".into(),
                thread_id: "t-ds".into(),
                cwd: dir.path().to_path_buf(),
                checkout: dir.path().to_path_buf(),
                library: dir.path().to_path_buf(),
                local_skills: None,
                prompt: "hi".into(),
                user_prompt: "hi".into(),
                context: String::new(),
                kind: RunKind::Turn,
                mode: PermissionMode::Supervised,
                model: None,
                effort: None,
                options: BTreeMap::new(),
                resume: None,
                mcp_url: None,
                server_url: None,
                run_dir,
                confine: None,
                crew_task: None,
                result_schema: None,
                attachments: Vec::new(),
                forge_identity: None,
            };
            let (tx, _rx) = tokio::sync::mpsc::channel(16);
            let handle = driver.start_run(spec, tx).await.unwrap();
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), handle.task).await;
            let captured = std::fs::read_to_string(&capture).expect("fake dsh captured env");
            assert_eq!(captured, "sk-bound-inst|from-instance|1|workspace-write");
        }
    }
}
