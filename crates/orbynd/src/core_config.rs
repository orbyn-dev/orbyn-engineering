use std::path::PathBuf;
use std::time::Duration;

use orbyn_core::CoreConfig;
use orbyn_core::agents::driver::harness::crew_delegation::CrewDelegationPolicy;
use orbyn_core::agents::driver::harness::{
    ApprovedVerificationProfile, OrbynHarnessConfig, default_crew_delegation_policy,
};
use orbyn_core::agents::engines::EngineConfig;

#[cfg(any(test, debug_assertions))]
use crate::config_env::dev_background_watch_interval;
use crate::config_env::{
    apply_kernel_env, background_watch_interval, crew_merge_config, env_flag, env_flag_default_on,
    known_engine_ids, parse_default_on_flag,
};
use crate::serve::ServeArgs;

const SANDBOX_MODES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];

pub(crate) fn core_config(args: &ServeArgs, base_url: String) -> Result<CoreConfig, String> {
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
    let harness_beta = env_flag_default_on("ORBYN_HARNESS_BETA");
    let harness_coding_mode = env_flag_default_on("ORBYN_HARNESS_CODING_MODE");
    let harness_verification_profiles = parse_harness_verification_profiles(
        std::env::var("ORBYN_HARNESS_VERIFY_PROFILES")
            .ok()
            .as_deref(),
    )?;
    let harness_crew_delegation = parse_harness_crew_delegation(
        std::env::var("ORBYN_HARNESS_CREW_DELEGATION")
            .ok()
            .as_deref(),
    )?;
    let harness_readonly_beta = parse_harness_readonly_beta(
        env_flag("ORBYN_HARNESS_READONLY_BETA"),
        std::env::var("ORBYN_HARNESS_LOCAL_ENDPOINT")
            .ok()
            .as_deref(),
        std::env::var("ORBYN_HARNESS_LOCAL_MODEL").ok().as_deref(),
        std::env::var("ORBYN_HARNESS_TOOLS_VERIFIED")
            .ok()
            .as_deref(),
    )?;
    config.engines = EngineConfig {
        claude_program: std::env::var("ORBYN_CLAUDE_BIN").unwrap_or(defaults.claude_program),
        codex_program: std::env::var("ORBYN_CODEX_BIN").unwrap_or(defaults.codex_program),
        codex_sandbox: sandbox,
        claude_task_tools: env_flag("ORBYN_CLAUDE_TASK_TOOLS"),
        harness_scripted_test: env_flag("ORBYN_HARNESS_SCRIPTED_TEST"),
        harness_beta,
        harness_readonly_beta,
        harness_coding_mode,
        harness_verification_profiles,
        harness_crew_delegation,
        lookup_latest: !env_flag("ORBYN_OFFLINE"),
        update_timeout: defaults.update_timeout,
        known_engine_ids: known_engine_ids(std::env::var_os("ORBYN_KNOWN_ENGINE_IDS").as_deref())?,
        approval_timeout: defaults.approval_timeout,
        engine_host: orbyn_core::agents::driver::host::HostConfig::from_env(std::env::var_os(
            "ORBYN_ENGINE_HOST",
        ))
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
    config.issue_matching = env_flag_default_on("ORBYN_ISSUE_MATCHING");
    config.multi_repo = env_flag_default_on("ORBYN_MULTI_REPO");
    config.repo_compatibility = env_flag_default_on("ORBYN_REPO_COMPATIBILITY");
    apply_kernel_env(&mut config)?;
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
pub(crate) fn apply_development_account(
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
pub(crate) fn apply_release_account(
    config: &mut CoreConfig,
    engine_url: Option<&str>,
) -> Result<(), String> {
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

/// Parses the opt-in read-only Orbyn Harness beta engine configuration from
/// startup environment variables. Disabled (`Ok(None)`) unless `enabled` is true.
pub(crate) fn parse_harness_readonly_beta(
    enabled: bool,
    endpoint: Option<&str>,
    model: Option<&str>,
    tools_verified: Option<&str>,
) -> Result<Option<OrbynHarnessConfig>, String> {
    if !enabled {
        return Ok(None);
    }
    let endpoint_url = endpoint
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            "ORBYN_HARNESS_READONLY_BETA requires ORBYN_HARNESS_LOCAL_ENDPOINT to be set to a loopback URL."
                .to_owned()
        })?;
    let model_id = model
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            "ORBYN_HARNESS_READONLY_BETA requires ORBYN_HARNESS_LOCAL_MODEL to be set.".to_owned()
        })?;
    let cfg = OrbynHarnessConfig::new(endpoint_url, model_id)
        .with_tools_verified(parse_default_on_flag(tools_verified));
    cfg.validate().map_err(|err| {
        format!(
            "Invalid ORBYN_HARNESS_READONLY_BETA configuration: {err}. \
             ORBYN_HARNESS_LOCAL_ENDPOINT must be a loopback URL such as http://127.0.0.1:8080/v1/chat/completions."
        )
    })?;
    Ok(Some(cfg))
}

/// Parses predeclared non-shell verification profiles from `ORBYN_HARNESS_VERIFY_PROFILES` JSON.
pub(crate) fn parse_harness_verification_profiles(
    raw: Option<&str>,
) -> Result<Vec<ApprovedVerificationProfile>, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    let profiles: Vec<ApprovedVerificationProfile> = serde_json::from_str(raw)
        .map_err(|err| format!("Invalid ORBYN_HARNESS_VERIFY_PROFILES JSON: {err}"))?;
    let mut seen = std::collections::HashSet::with_capacity(profiles.len());
    for profile in &profiles {
        profile.validate().map_err(|err| {
            format!(
                "Invalid verification profile '{}' in ORBYN_HARNESS_VERIFY_PROFILES: {err}",
                profile.profile_id
            )
        })?;
        if !seen.insert(profile.profile_id.as_str()) {
            return Err(format!(
                "Duplicate verification profile_id '{}' in ORBYN_HARNESS_VERIFY_PROFILES",
                profile.profile_id
            ));
        }
    }
    Ok(profiles)
}

pub(crate) fn parse_harness_crew_delegation(
    raw: Option<&str>,
) -> Result<Option<CrewDelegationPolicy>, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Some(default_crew_delegation_policy()));
    };
    if raw == "0" || raw.eq_ignore_ascii_case("false") {
        return Ok(None);
    }
    if raw == "1" || raw.eq_ignore_ascii_case("true") {
        return Ok(Some(default_crew_delegation_policy()));
    }
    let p: CrewDelegationPolicy = serde_json::from_str(raw)
        .map_err(|e| format!("Invalid ORBYN_HARNESS_CREW_DELEGATION JSON: {e}"))?;
    if p.max_concurrent_workers == 0 {
        return Err("Invalid ORBYN_HARNESS_CREW_DELEGATION: max_concurrent_workers >= 1".into());
    }
    Ok(Some(p))
}
