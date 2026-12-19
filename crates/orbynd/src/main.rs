//! `orbynd`: transport and CLI over `orbyn-core`.

mod config_env;
mod http;
mod recent_events;
mod routes;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
#[cfg(any(test, debug_assertions))]
use config_env::dev_background_watch_interval;
use config_env::{
    apply_kernel_env, background_watch_interval, crew_merge_config, env_flag, env_flag_default_on,
    known_engine_ids,
};
use http::AppState;
use http::access::Access;
use orbyn_core::agents::engines::EngineConfig;
use orbyn_core::crew::ShellBrowserHost;
use orbyn_core::util::{random_token, sha256_hex};
use orbyn_core::{Core, CoreConfig, CoreError};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};
mod core_config;
mod serve;
use serve::{ServeArgs, serve};

const SANDBOX_MODES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];

#[derive(Parser)]
#[command(name = "orbynd", version, about = "Orbyn Engineering core service")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API and UI.
    Serve(ServeArgs),
}

fn core_config(args: &ServeArgs, base_url: String) -> Result<CoreConfig, String> {
    let data_dir = args
        .data_dir
        .clone()
        .or_else(orbyn_core::app::default_data_dir)
        .ok_or("Set --data-dir: no app-data directory could be found.")?;
    let mut config = CoreConfig::new(data_dir, base_url);
    if args.skills_dir.is_some() {
        tracing::warn!("--skills-dir is ignored: skills come from the managed workspace");
    }
    config.update_manifest.clone_from(&args.update_manifest);
    if let Some(url) = &args.workspace_url {
        config.workspace_url.clone_from(url);
    }
    config.library_bundle.clone_from(&args.library_bundle);
    let defaults = EngineConfig::default();
    let sandbox = std::env::var("ORBYN_CODEX_SANDBOX").unwrap_or(defaults.codex_sandbox);
    if !SANDBOX_MODES.contains(&sandbox.as_str()) {
        return Err(format!(
            "ORBYN_CODEX_SANDBOX must be one of {SANDBOX_MODES:?}."
        ));
    }
    config.engines = EngineConfig {
        claude_program: std::env::var("ORBYN_CLAUDE_BIN").unwrap_or(defaults.claude_program),
        codex_program: std::env::var("ORBYN_CODEX_BIN").unwrap_or(defaults.codex_program),
        codex_sandbox: sandbox,
        claude_task_tools: env_flag("ORBYN_CLAUDE_TASK_TOOLS"),
        lookup_latest: !env_flag("ORBYN_OFFLINE"),
        update_timeout: defaults.update_timeout,
        known_engine_ids: known_engine_ids(std::env::var_os("ORBYN_KNOWN_ENGINE_IDS").as_deref())?,
        approval_timeout: defaults.approval_timeout,
        engine_host: orbyn_core::agents::driver::host::HostConfig::from_env(
            std::env::var_os("ORBYN_ENGINE_HOST"),
            std::env::var("ORBYN_ENGINE_HOST_CLAUDE").ok().as_deref(),
        )
        .map(|host| {
            host.with_acp(std::env::var("ORBYN_ENGINE_HOST_ACP").ok().as_deref())
                .with_cursor(std::env::var("ORBYN_ENGINE_HOST_CURSOR").ok().as_deref())
                .with_pi(std::env::var("ORBYN_ENGINE_HOST_PI").ok().as_deref())
        }),
        ..defaults
    };
    if let Ok(seconds) = std::env::var("ORBYN_APPROVAL_TIMEOUT_SECS") {
        let seconds: u64 = seconds
            .parse()
            .map_err(|_| "ORBYN_APPROVAL_TIMEOUT_SECS must be a number.".to_owned())?;
        config.approval_timeout = Duration::from_secs(seconds);
    }
    config.desktop_program = std::env::var("ORBYN_AGENT_DESKTOP").ok();
    config.browser_path = std::env::var_os("ORBYN_BROWSER").map(PathBuf::from);
    if let Ok(url) = std::env::var("ORBYN_ACP_REGISTRY_URL") {
        config.acp_registry_url = url;
    }
    config.browser_headless = env_flag("ORBYN_BROWSER_HEADLESS");
    config.browser_in_process_gpu = env_flag("ORBYN_BROWSER_IN_PROCESS_GPU");
    #[cfg(debug_assertions)]
    development_account(&mut config)?;
    #[cfg(not(debug_assertions))]
    apply_release_account(
        &mut config,
        std::env::var("ORBYN_ENGINE_URL").ok().as_deref(),
    )?;
    // Crew Preview is on by default; ORBYN_CREW_PREVIEW=0 or =false opts out.
    config.crew_preview = env_flag_default_on("ORBYN_CREW_PREVIEW");
    // Order 4 Slice F1: opt-in, default OFF. ORBYN_CREW_WAKE_SUPPRESSION=1 or =true turns on
    // CI-recheck wake suppression only; independent of Crew Preview, observation and execution policy.
    config.crew_wake_suppression = env_flag("ORBYN_CREW_WAKE_SUPPRESSION");
    // Debug builds only: the web real-service specs seed a skill proposal through this test seam. A release build
    // has neither the flag nor the route.
    #[cfg(debug_assertions)]
    {
        config.dev_seed_proposals = env_flag("ORBYN_DEV_SEED_PROPOSALS");
        config.dev_seed_merges = env_flag("ORBYN_DEV_SEED_MERGES");
        config
            .dev_agent_device_install_url
            .clone_from(&args.dev_agent_device_install_url);
    }
    // Debug builds only: a real-service test shortens the hourly cleanup check. A release build ignores it.
    #[cfg(debug_assertions)]
    if let Some(millis) = std::env::var("ORBYN_AUTO_CLEANUP_CHECK_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|millis| *millis > 0)
    {
        config.auto_cleanup_check = Duration::from_millis(millis);
    }
    // Debug builds only: a real-service test shortens a watch's window. A release build ignores it.
    #[cfg(debug_assertions)]
    {
        config.crew_watch_window_secs = std::env::var("ORBYN_CREW_WATCH_WINDOW_SECS")
            .ok()
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|secs| *secs > 0);
    }
    config.code_mode = env_flag_default_on("ORBYN_CODE_MODE");
    config.issues = env_flag_default_on("ORBYN_ISSUES");
    config.multi_repo = env_flag_default_on("ORBYN_MULTI_REPO");
    apply_kernel_env(&mut config);
    (
        config.crew_merge_required_checks,
        config.crew_merge_watch_interval,
    ) = crew_merge_config(
        config.crew_preview,
        std::env::var_os("ORBYN_CREW_REQUIRED_CHECKS").as_deref(),
        std::env::var_os("ORBYN_CREW_WATCH_INTERVAL_SECS").as_deref(),
    )?;
    config.crew_background_watch_interval = if config.crew_preview {
        background_watch_interval(
            std::env::var_os("ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS").as_deref(),
        )?
    } else {
        None
    };
    #[cfg(any(test, debug_assertions))]
    {
        config.dev_background_watch_interval = dev_background_watch_interval(
            config.crew_preview,
            std::env::var_os("ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS").as_deref(),
        )?;
    }
    Ok(config)
}

/// Turns on a local account backend, for debug builds only: either the in-memory
/// development stand-in or a loopback Engine (requiring `--features engine-client`).
/// A release build has neither switch, so the account stays `Off` there. Real sign-in
/// is `Off` until every condition in docs/account.md, "Sign-in gate", holds.
#[cfg(debug_assertions)]
fn development_account(config: &mut CoreConfig) -> Result<(), String> {
    let dev = env_flag("ORBYN_ACCOUNT_DEV");
    let engine_url = std::env::var("ORBYN_ENGINE_URL").ok();
    apply_development_account(config, dev, engine_url.as_deref())
}

#[cfg(debug_assertions)]
fn apply_development_account(
    config: &mut CoreConfig,
    dev: bool,
    engine_url: Option<&str>,
) -> Result<(), String> {
    let engine_url = engine_url.map(str::trim).filter(|value| !value.is_empty());
    match (dev, engine_url) {
        (true, Some(_)) => Err(
            "Both the development account stand-in and ORBYN_ENGINE_URL are set; choose one local account backend."
                .to_owned(),
        ),
        (true, None) => {
            config.account_gate = orbyn_core::account::AccountGate::LocalOnly;
            config.account_backend = orbyn_core::account::AccountBackendKind::Development;
            Ok(())
        }
        (false, Some(address)) => enable_local_engine(config, address),
        (false, None) => Ok(()),
    }
}

#[cfg(all(debug_assertions, feature = "engine-client"))]
fn enable_local_engine(config: &mut CoreConfig, address: &str) -> Result<(), String> {
    orbyn_core::account::engine::validate_local_address(address).map_err(|_| {
        "ORBYN_ENGINE_URL must be a loopback IP literal URL such as http://127.0.0.1:8080 (with no credentials)."
            .to_owned()
    })?;
    config.account_gate = orbyn_core::account::AccountGate::LocalOnly;
    config.account_backend = orbyn_core::account::AccountBackendKind::Engine {
        address: address.to_owned(),
    };
    Ok(())
}

#[cfg(all(debug_assertions, not(feature = "engine-client")))]
fn enable_local_engine(_config: &mut CoreConfig, _address: &str) -> Result<(), String> {
    Err("ORBYN_ENGINE_URL requires building orbynd with `--features engine-client`.".to_owned())
}

/// Configures the release Orbyn Account backend from `ORBYN_ENGINE_URL` (defaulting to
/// [`orbyn_core::account::DEFAULT_ENGINE_URL`]).
#[cfg_attr(debug_assertions, allow(dead_code))]
fn apply_release_account(config: &mut CoreConfig, engine_url: Option<&str>) -> Result<(), String> {
    let override_url = engine_url.map(str::trim).filter(|value| !value.is_empty());
    #[cfg(feature = "engine-client")]
    {
        let address = override_url.unwrap_or(orbyn_core::account::DEFAULT_ENGINE_URL);
        orbyn_core::account::engine::validate_engine_address(address).map_err(|_| {
            "ORBYN_ENGINE_URL must be an https:// URL or a loopback IP literal URL such as http://127.0.0.1:8080 (with no credentials, query, or path)."
                .to_owned()
        })?;
        config.account_gate = orbyn_core::account::AccountGate::On;
        config.account_backend = orbyn_core::account::AccountBackendKind::Engine {
            address: address.to_owned(),
        };
        Ok(())
    }
    #[cfg(not(feature = "engine-client"))]
    {
        let _ = config;
        if override_url.is_some() {
            return Err(
                "ORBYN_ENGINE_URL requires building orbynd with `--features engine-client`."
                    .to_owned(),
            );
        }
        Ok(())
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    orbyn_core::host::confine::linux::maybe_exec_confined_from_args();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Failed to start runtime: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    runtime.block_on(async_main())
}

async fn async_main() -> std::process::ExitCode {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(
                    EnvFilter::try_from_env("ORBYN_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
                ),
        )
        .with(recent_events::RecentEvents.with_filter(LevelFilter::WARN))
        .init();
    let cli = Cli::parse();
    let outcome = match cli.command {
        Command::Serve(args) => serve(args).await,
    };
    match outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod known_engine_config_tests {
    use crate::config_env::known_engine_ids;
    #[test]
    fn known_discovery_config_is_optional_and_rejects_invalid_json() {
        assert_eq!(known_engine_ids(None).unwrap(), None);
        assert_eq!(
            known_engine_ids(Some(std::ffi::OsStr::new("[]"))).unwrap(),
            Some(Vec::new())
        );
        assert_eq!(
            known_engine_ids(Some(std::ffi::OsStr::new(r#"["opencode"]"#))).unwrap(),
            Some(vec!["opencode".into()])
        );
        for value in ["", "broken", "null", "{}", "[1]", r#""opencode""#] {
            assert_eq!(
                known_engine_ids(Some(std::ffi::OsStr::new(value))).unwrap_err(),
                "ORBYN_KNOWN_ENGINE_IDS must be a JSON array of strings.",
                "{value}"
            );
        }
    }
}

#[cfg(test)]
mod crew_merge_config_tests {
    use crate::config_env::crew_merge_config;
    use std::ffi::OsStr;

    #[test]
    fn merge_policy_is_local_bounded_and_off_without_preview() {
        assert_eq!(
            crew_merge_config(false, Some(OsStr::new("bad")), Some(OsStr::new("1"))).unwrap(),
            (Vec::new(), None)
        );
        assert_eq!(
            crew_merge_config(true, None, None).unwrap(),
            (Vec::new(), None)
        );
        let (checks, interval) = crew_merge_config(
            true,
            Some(OsStr::new(r#"["Rust (windows-2022)","Web"]"#)),
            Some(OsStr::new("60")),
        )
        .unwrap();
        assert_eq!(checks, ["Rust (windows-2022)", "Web"]);
        assert_eq!(interval, Some(std::time::Duration::from_secs(60)));
        for bad in ["null", "{}"] {
            assert_eq!(
                crew_merge_config(true, Some(OsStr::new(bad)), None).unwrap_err(),
                "ORBYN_CREW_REQUIRED_CHECKS must be a JSON array of check names.",
                "{bad}"
            );
        }
        for bad in [r#"[""]"#, r#"["ci","ci"]"#, r#"[" ci"]"#] {
            assert_eq!(
                crew_merge_config(true, Some(OsStr::new(bad)), None).unwrap_err(),
                "ORBYN_CREW_REQUIRED_CHECKS accepts at most 128 unique nonempty check names of at most 200 bytes.",
                "{bad}"
            );
        }
        for bad in ["0", "59", "86401", "invalid", "-1"] {
            assert_eq!(
                crew_merge_config(true, None, Some(OsStr::new(bad))).unwrap_err(),
                "ORBYN_CREW_WATCH_INTERVAL_SECS must be 60 to 86400, or unset to disable.",
                "{bad}"
            );
        }
    }
}

#[cfg(test)]
mod background_watch_interval_tests {
    use crate::config_env::{background_watch_interval, dev_background_watch_interval};
    use std::ffi::OsStr;

    #[test]
    fn background_interval_is_off_by_default_and_bounded() {
        assert_eq!(background_watch_interval(None).unwrap(), None);
        assert_eq!(
            background_watch_interval(Some(OsStr::new("60"))).unwrap(),
            Some(std::time::Duration::from_secs(60))
        );
        assert_eq!(
            background_watch_interval(Some(OsStr::new("86400"))).unwrap(),
            Some(std::time::Duration::from_secs(86400))
        );
        for bad in ["0", "59", "86401", "invalid", "-1"] {
            assert_eq!(
                background_watch_interval(Some(OsStr::new(bad))).unwrap_err(),
                "ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS must be 60 to 86400, or unset for off.",
                "{bad}"
            );
        }
    }

    #[test]
    fn dev_background_interval_is_off_without_preview_and_bounded() {
        assert_eq!(
            dev_background_watch_interval(false, Some(OsStr::new("bad"))).unwrap(),
            None
        );
        assert_eq!(dev_background_watch_interval(true, None).unwrap(), None);
        assert_eq!(
            dev_background_watch_interval(true, Some(OsStr::new("50"))).unwrap(),
            Some(std::time::Duration::from_millis(50))
        );
        assert_eq!(
            dev_background_watch_interval(true, Some(OsStr::new("86400000"))).unwrap(),
            Some(std::time::Duration::from_secs(86400))
        );
        for bad in ["0", "49", "86400001", "invalid", "-1"] {
            assert_eq!(
                dev_background_watch_interval(true, Some(OsStr::new(bad))).unwrap_err(),
                "ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS must be 50 to 86400000, or unset.",
                "{bad}"
            );
        }
    }
}

#[cfg(test)]
mod default_on_flag_tests {
    use crate::config_env::parse_default_on_flag;

    #[test]
    fn default_on_flags_stay_on_unless_explicitly_disabled() {
        for raw in [None, Some(""), Some("1"), Some("true")] {
            assert!(parse_default_on_flag(raw), "{raw:?}");
        }
        for raw in [Some("0"), Some("false")] {
            assert!(!parse_default_on_flag(raw), "{raw:?}");
        }
    }
}
