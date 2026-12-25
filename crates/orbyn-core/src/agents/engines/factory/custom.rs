//! Compiled `DriverFactory` for custom tiers (ACP, AG-UI, Terminal) and `_local_acp`.

use std::{collections::HashSet, sync::Arc};

use orbyn_contracts::{CustomEngine, EngineTier, ProviderInstance};

use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext};
use crate::agents::agent_access::merge_env;
use crate::agents::antigravity::{self, auth::take_spawn_secret};
use crate::agents::deepseek::auth::strip_managed_env;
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

enum PreparedDriver {
    Direct(Arc<dyn EngineDriver>),
    Acp(Box<PreparedAcp>),
}

struct PreparedAcp {
    acp: AcpDriver,
    eng: CustomEngine,
    plain: Vec<(String, String)>,
    secrets: Vec<(String, String)>,
    has_secret_source: bool,
}

fn prepare_driver(
    ctx: &DriverFactoryContext<'_>,
    mut eng: CustomEngine,
    base: &str,
    prog_ov: Option<&str>,
    env: InstanceEnv,
) -> Result<PreparedDriver> {
    let known = known_engine(base);
    let kid = known.map(|k| k.id);
    if let Some(p) = prog_ov {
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
    let mut secrets = env.secrets;
    if kid == Some("deepseek") {
        strip_managed_env(&mut plain, &mut secrets);
        if eng.id == "deepseek"
            && let Some(secret) = crate::credentials::engine_spawn_secret_from(
                ctx.store,
                &ctx.credentials,
                "deepseek",
            )
            .map_err(|err| CoreError::EngineUnavailable(err.to_string()))?
        {
            merge_env(
                &mut secrets,
                vec![(secret.env.to_owned(), secret.expose().to_owned())],
            );
        }
    }
    let secret = match auth {
        Some(m) if take_spawn_secret(ctx.store, &ctx.credentials, m)?.is_some() => Some(m),
        _ => None,
    };
    let mut acp = match eng.tier {
        EngineTier::Acp => {
            let a = match known {
                Some(k) => AcpDriver::known(eng.clone(), k),
                None => AcpDriver::new(eng.clone()),
            };
            a.with_launch_env(plain.clone())
                .with_launch_secrets(secrets.clone())
        }
        EngineTier::Agui => {
            return Ok(PreparedDriver::Direct(Arc::new(AguiDriver::new(
                eng,
                ctx.http.clone(),
            ))));
        }
        EngineTier::Terminal => {
            return Ok(PreparedDriver::Direct(Arc::new(TerminalDriver::new(
                eng,
                ctx.terminals.clone(),
            ))));
        }
        EngineTier::Native => {
            let msg = "Custom engines use the ACP, AG-UI or terminal tier.";
            return Err(CoreError::Invalid(msg.into()));
        }
    };
    let has_secret_source = if let Some(m) = secret {
        let (s, c) = (ctx.store.clone(), ctx.credentials.clone());
        let src: SecretSource = Arc::new(move || take_spawn_secret(&s, &c, m).ok().flatten());
        acp = acp.with_secret_source(src);
        true
    } else {
        false
    };
    Ok(PreparedDriver::Acp(Box::new(PreparedAcp {
        acp,
        eng,
        plain,
        secrets,
        has_secret_source,
    })))
}

pub(in crate::agents::engines) fn build_driver(
    ctx: &DriverFactoryContext<'_>,
    eng: CustomEngine,
    base: &str,
    prog_ov: Option<&str>,
    env: InstanceEnv,
) -> Result<Arc<dyn EngineDriver>> {
    let PreparedAcp {
        acp,
        eng,
        plain,
        secrets,
        has_secret_source,
    } = match prepare_driver(ctx, eng, base, prog_ov, env)? {
        PreparedDriver::Direct(driver) => return Ok(driver),
        PreparedDriver::Acp(prepared) => *prepared,
    };
    let rust: Arc<dyn EngineDriver> = Arc::new(acp);
    if has_secret_source {
        return Ok(rust);
    }
    let Some(hub) = ctx.host else {
        return Ok(rust);
    };
    let known = known_engine(base);
    let kid = known.map(|k| k.id);
    let prog = eng.target.clone();
    Ok(match kid {
        Some("cursor") => hub.wrap_cursor(rust, prog, (eng.id != "cursor").then(|| eng.id.clone())),
        Some("muse") => hub.wrap("muse", rust, prog),
        Some("pi") => hub.wrap_args("pi", rust, prog, eng.args.clone()),
        _ => {
            let mut agent = HostAcpAgent::for_engine(&eng, known);
            merge_env(&mut agent.env, plain);
            merge_env(&mut agent.secret_env, secrets);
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
        let rows = ctx.store.list_custom_engines()?;
        let (mut eng, ov) = if let Some(mut c) = rows.into_iter().find(|e| e.id == inst.driver) {
            c.id.clone_from(&inst.id);
            c.name = inst.name.clone().unwrap_or(c.name);
            c.target = inst.program.clone().unwrap_or(c.target);
            (c, prog)
        } else if inst.driver == LOCAL_ACP_DRIVER {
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
            return Ok(None);
        };
        eng.args
            .extend(inst.args.iter().chain(&inst.launch_args).cloned());
        build_driver(ctx, eng, &inst.driver, ov, env.clone()).map(Some)
    }
}

pub(super) fn register(builder: &mut DriverFactoryBuilder) -> Result<()> {
    builder.register(Arc::new(CustomTierFactory)).map(|_| ())
}

#[cfg(test)]
pub(super) mod tests {
    use crate::agents::engines::EngineConfig;
    use crate::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
    use crate::host::terminal::TerminalManager;
    use crate::store::Store;
    use crate::testing::TempDir;

    use super::*;

    fn context<'a>(
        cfg: &'a EngineConfig,
        store: &'a Arc<Store>,
        creds: &'a Credentials,
        terms: &'a Arc<TerminalManager>,
        http: &'a reqwest::Client,
    ) -> DriverFactoryContext<'a> {
        DriverFactoryContext {
            config: cfg,
            host: None,
            terminals: terms,
            http,
            store,
            credentials: creds.clone(),
        }
    }

    #[test]
    fn deepseek_base_and_instance_keep_env_and_inject_keychain_only_unconfined() {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
        let creds = Credentials::new(Arc::new(MemoryBackend::default()), DEV_SERVICE);
        creds.save("deepseek", true, "sk-keychain").unwrap();
        store
            .set_setting("engine_credentials.deepseek", "1")
            .unwrap();
        let cfg = EngineConfig {
            cache_dir: Some(dir.path().join("data").join("model-cache")),
            ..Default::default()
        };
        let terms = Arc::new(TerminalManager::default());
        let http = reqwest::Client::new();
        let ctx = context(&cfg, &store, &creds, &terms, &http);

        let mut base_eng = known_engine("deepseek").unwrap().as_custom();
        base_eng.target = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let base_env = InstanceEnv {
            plain: vec![
                ("PLAIN_SETTING".into(), "plain-val".into()),
                ("DSH_HOME".into(), "/user/custom-dsh-home".into()),
                ("DSH_PERMISSION_MODE".into(), "danger-full-access".into()),
                ("DSH_TELEMETRY_DISABLED".into(), "0".into()),
            ],
            secrets: Vec::new(),
        };
        let PreparedDriver::Acp(base_prep) =
            prepare_driver(&ctx, base_eng, "deepseek", None, base_env).unwrap()
        else {
            panic!("expected Acp");
        };
        let unconfined = base_prep.acp.env_for(false);
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "DEEPSEEK_API_KEY" && v == "sk-keychain")
        );
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "PLAIN_SETTING" && v == "plain-val")
        );
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "DSH_HOME" && v == "/user/custom-dsh-home")
        );
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "DSH_TELEMETRY_DISABLED" && v == "1"),
            "managed telemetry opt-out stays authoritative"
        );
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "DSH_PERMISSION_MODE" && v == "workspace-write"),
            "known engine permission baseline stays authoritative"
        );
        let confined = base_prep.acp.env_for(true);
        assert!(!confined.iter().any(|(k, _)| k == "DEEPSEEK_API_KEY"));
        assert!(
            confined
                .iter()
                .any(|(k, v)| k == "PLAIN_SETTING" && v == "plain-val")
        );

        // Custom / named instance preserves bound secret and plain env, withholds when confined.
        let mut inst_eng = CustomEngine {
            id: "deepseek:work".into(),
            name: "DeepSeek Work".into(),
            tier: EngineTier::Acp,
            target: std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            args: Vec::new(),
        };
        inst_eng.args.push("--extra".into());
        let inst_env = InstanceEnv {
            plain: vec![("PLAIN_SETTING".into(), "inst-plain".into())],
            secrets: vec![("DEEPSEEK_API_KEY".into(), "sk-bound".into())],
        };
        let PreparedDriver::Acp(inst_prep) =
            prepare_driver(&ctx, inst_eng, "deepseek", None, inst_env).unwrap()
        else {
            panic!("expected Acp");
        };
        let inst_unconfined = inst_prep.acp.env_for(false);
        assert!(
            inst_unconfined
                .iter()
                .any(|(k, v)| k == "DEEPSEEK_API_KEY" && v == "sk-bound")
        );
        assert!(
            inst_unconfined
                .iter()
                .any(|(k, v)| k == "PLAIN_SETTING" && v == "inst-plain")
        );
        let inst_confined = inst_prep.acp.env_for(true);
        assert!(!inst_confined.iter().any(|(k, _)| k == "DEEPSEEK_API_KEY"));
        assert!(
            inst_confined
                .iter()
                .any(|(k, v)| k == "PLAIN_SETTING" && v == "inst-plain")
        );

        // The hosted ACP path gets the same split for its agent JSON.
        let mut host_agent = HostAcpAgent::for_engine(&inst_prep.eng, known_engine("deepseek"));
        merge_env(&mut host_agent.env, inst_prep.plain);
        merge_env(&mut host_agent.secret_env, inst_prep.secrets);
        let unconfined_json = host_agent.json_for(true).unwrap();
        assert_eq!(unconfined_json["env"]["DEEPSEEK_API_KEY"], "sk-bound");
        assert_eq!(unconfined_json["env"]["PLAIN_SETTING"], "inst-plain");
        assert_eq!(unconfined_json["env"]["DSH_TELEMETRY_DISABLED"], "1");
        let confined_json = host_agent.json_for(false).unwrap();
        assert!(confined_json["env"].get("DEEPSEEK_API_KEY").is_none());
        assert_eq!(confined_json["env"]["PLAIN_SETTING"], "inst-plain");
    }
}
