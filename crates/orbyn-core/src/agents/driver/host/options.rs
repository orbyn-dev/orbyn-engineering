//! What a run asks the host for, in each family's own shape (the protocol keeps `options`
//! family-shaped on purpose, so one SDK's vocabulary never leaks into another's).

use std::path::Path;

use serde_json::{Map, Value, json};

use super::acp::HostAcpAgent;
use crate::agents::driver::{InstanceEnv, MCP_SERVER_NAME, RunSpec};
use crate::agents::engines::instances::is_endpoint_env_key;
use crate::error::Result;

/// Per-instance Claude account and router options for SDK spawns.
#[derive(Default)]
pub struct ClaudeAccountOptions<'a> {
    pub config_dir: Option<&'a Path>,
    pub base_url: Option<&'a str>,
    /// Router auth token (`ANTHROPIC_AUTH_TOKEN`); injected into `sdk.env` only
    /// for unconfined runs and never serialized into `settings.json` or logs.
    pub router_token: Option<&'a str>,
    /// The named connection's non-secret environment and bound keychain secrets (for example
    /// `ANTHROPIC_API_KEY`); injected into `sdk.env` only, never into profile files or logs.
    pub extra_env: &'a [(String, String)],
    /// The named connection's bound keychain secrets; withheld from confined runs.
    pub extra_secrets: &'a [(String, String)],
}
/// Claude: the Agent SDK's `query()` options under `sdk`, and the person's own `claude` path.
/// The permission mode is `"auto"` only when `PermissionMode::Auto` is requested and Claude's
/// settings have not disabled auto mode; otherwise `"default"`.
#[allow(dead_code)]
pub fn claude(spec: &RunSpec, claude_path: Option<&Path>) -> Value {
    claude_with(
        spec,
        claude_path,
        false,
        None,
        ClaudeAccountOptions::default(),
    )
}
/// Full Claude SDK options builder with host-configured task tools, auto-compact window,
/// and optional per-instance Claude account/router configuration.
pub fn claude_with(
    spec: &RunSpec,
    claude_path: Option<&Path>,
    claude_task_tools: bool,
    auto_compact_window: Option<u32>,
    account: ClaudeAccountOptions<'_>,
) -> Value {
    let config_dir = account.config_dir;
    let mut sdk = Map::new();
    let permission_mode =
        crate::agents::driver::claude::args::permission_mode_arg(spec.mode, &spec.cwd, config_dir);
    sdk.insert("permissionMode".into(), json!(permission_mode));
    // The CLI driver loads every settings source, so the checkout's CLAUDE.md and skills work.
    sdk.insert("settingSources".into(), json!(["user", "project", "local"]));
    if let Some(settings) =
        crate::agents::driver::claude::settings::launch_settings(spec, auto_compact_window)
    {
        sdk.insert("settings".into(), settings);
    }
    if let Some(agents) = crate::agents::driver::claude::settings::library_agents(&spec.library) {
        sdk.insert("agents".into(), agents);
    }
    if let Some(model) = &spec.model {
        sdk.insert("model".into(), json!(model));
    }
    if let Some(effort) = spec
        .effort
        .as_deref()
        .and_then(crate::agents::driver::claude::args::normalize_effort)
    {
        sdk.insert("effort".into(), json!(effort));
    }
    if let Some(url) = &spec.mcp_url {
        sdk.insert(
            "mcpServers".into(),
            json!({ (MCP_SERVER_NAME): { "type": "http", "url": url } }),
        );
    }
    if !spec.context.trim().is_empty() {
        sdk.insert(
            "systemPrompt".into(),
            json!({ "type": "preset", "preset": "claude_code", "append": spec.context }),
        );
    }
    // The checkout is the start folder; the library and device-local skills come in as `--add-dir`.
    let mut extra_dirs: Vec<&Path> = Vec::new();
    for dir in [
        Some(spec.checkout.as_path()),
        Some(spec.library.as_path()),
        spec.local_skills.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if dir != spec.cwd && !extra_dirs.contains(&dir) {
            extra_dirs.push(dir);
        }
    }
    if !extra_dirs.is_empty() {
        sdk.insert("additionalDirectories".into(), json!(extra_dirs));
    }
    let mut env = std::collections::BTreeMap::<String, String>::new();
    for (name, value) in crate::agents::driver::claude::args::run_env(
        claude_task_tools,
        spec.confine.is_some(),
        std::env::var_os("CLAUDE_CODE_ENABLE_TODO_TOOLS").as_deref(),
    ) {
        env.insert(name.to_owned(), value.to_owned());
    }
    if let Some(task) = spec.crew_task.as_deref() {
        for (name, value) in crate::agents::driver::worker_identity::worker_env(
            task,
            "claude",
            spec.model.as_deref(),
        ) {
            env.insert(name.to_owned(), value);
        }
    }
    // Matches t3code ClaudeAdapter.ts:3040-3042 & 7014-7045: enable Claude in Chrome via
    // CLAUDE_CODE_ENABLE_CFC=1 when unconfined and the extension is present without opt-out.
    if spec.confine.is_none()
        && crate::agents::driver::claude::parity::chrome::is_chrome_enabled(config_dir)
    {
        env.insert("CLAUDE_CODE_ENABLE_CFC".into(), "1".into());
    }
    if let Some(dir) = config_dir {
        env.insert(
            "CLAUDE_CONFIG_DIR".into(),
            dir.to_string_lossy().into_owned(),
        );
    }
    if let Some(url) = account
        .base_url
        .map(str::trim)
        .filter(|url| !url.is_empty())
    {
        env.insert("ANTHROPIC_BASE_URL".into(), url.to_owned());
        env.insert("ANTHROPIC_API_KEY".into(), String::new());
        if spec.confine.is_none()
            && let Some(token) = account
                .router_token
                .map(str::trim)
                .filter(|token| !token.is_empty())
        {
            env.insert("ANTHROPIC_AUTH_TOKEN".into(), token.to_owned());
        }
    }
    // The connection's own environment and bound keychain secrets come after the account
    // defaults, so an explicit instance secret (for example ANTHROPIC_API_KEY) reaches the
    // SDK child process. Orbyn's own runtime variables below stay authoritative.
    for (name, value) in account.extra_env {
        // Endpoint variables never override the declared endpoint. A confined run also
        // withholds secret-like legacy plain values (for example ANTHROPIC_AUTH_TOKEN),
        // matching the bound-secret rule.
        if is_endpoint_env_key(name)
            || (spec.confine.is_some()
                && crate::agents::engines::instances::is_secret_like_env_key(name))
        {
            continue;
        }
        env.insert(name.clone(), value.clone());
    }
    // Bound secrets never reach a confined worker's process; its router token is withheld
    // above for the same reason.
    if spec.confine.is_none() {
        for (name, value) in account.extra_secrets {
            if is_endpoint_env_key(name) {
                continue;
            }
            env.insert(name.clone(), value.clone());
        }
    }
    for (name, value) in crate::agents::agent_access::env(spec) {
        env.insert(name, value);
    }
    if !env.is_empty() {
        sdk.insert("env".into(), json!(env));
    }
    let mut options = Map::new();
    options.insert("sdk".into(), Value::Object(sdk));
    if let Some(path) = claude_path {
        options.insert("claudePath".into(), json!(path));
    }
    Value::Object(options)
}
/// Filters a named instance's environment and bound keychain secrets for a hosted engine
/// spawn, enforcing endpoint binding and confinement isolation:
/// - Endpoint-override keys (`*_BASE_URL`, `*_API_URL`, `*_API_BASE`, `*_ENDPOINT`, etc.)
///   are always stripped.
/// - Confined runs (`spec.confine.is_some()`) withhold both `instance_env.secrets` and any
///   secret-like legacy keys in `instance_env.plain`.
pub(super) fn filtered_instance_env(
    spec: &RunSpec,
    instance_env: &InstanceEnv,
) -> std::collections::BTreeMap<String, String> {
    let confined = spec.confine.is_some();
    let mut env = std::collections::BTreeMap::new();
    for (name, value) in &instance_env.plain {
        if is_endpoint_env_key(name)
            || (confined && crate::agents::engines::instances::is_secret_like_env_key(name))
        {
            continue;
        }
        env.insert(name.clone(), value.clone());
    }
    if !confined {
        for (name, value) in &instance_env.secrets {
            if is_endpoint_env_key(name) {
                continue;
            }
            env.insert(name.clone(), value.clone());
        }
    }
    env
}
/// Cursor: delegates to `cursor::open_options` (`mode`, `runtimeMode`, `autoReview`,
/// Windows-safe sandbox, workspace MCP expansion, and per-instance auth state).
pub fn cursor(spec: &RunSpec, env: &InstanceEnv) -> Value {
    super::cursor::open_options(spec, None, None, env)
}
/// Muse Code: model, effort, approval mode (`supervised`, `auto`, `full-access`),
/// sandbox override (`disableSandbox` for full-access), and the run's MCP endpoint.
pub fn muse(spec: &RunSpec, env: &InstanceEnv) -> Value {
    use orbyn_contracts::PermissionMode;

    let mut options = Map::new();
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = &spec.effort {
        options.insert("effort".into(), json!(effort));
    }
    let mode = match spec.mode {
        PermissionMode::Auto => "auto",
        PermissionMode::FullAccess => "full-access",
        PermissionMode::Supervised | PermissionMode::AutoEdits | PermissionMode::NoApprovals => {
            "supervised"
        }
    };
    options.insert("mode".into(), json!(mode));
    options.insert(
        "disableSandbox".into(),
        json!(spec.mode == PermissionMode::FullAccess),
    );
    if let Some(url) = &spec.mcp_url {
        options.insert("mcpUrl".into(), json!(url));
    }
    let filtered = filtered_instance_env(spec, env);
    if !filtered.is_empty() {
        options.insert("env".into(), json!(filtered));
    }
    Value::Object(options)
}
/// OpenCode: model, effort, the run's MCP endpoint, optional `disabledSkills`,
/// and `disableBackgroundCompaction` (off by default and always off for Crew tasks and
/// channel-bot child runs).
pub fn opencode(spec: &RunSpec, env: &InstanceEnv) -> Value {
    let mut options = Map::new();
    // A connection that declares a server URL attaches to that running server; an unbound
    // connection leaves this out so the host starts OpenCode's own local server.
    if let Some(url) = spec
        .server_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    {
        options.insert("serverUrl".into(), json!(url));
        // An external server's password lives in the keychain bound to this URL; it reaches
        // the host only as this option, never as environment or logs. Confined runs are
        // refused before a server-URL connection starts, so no secret leaves here for them.
        if spec.confine.is_none() {
            let password = env
                .secrets
                .iter()
                .filter(|(key, _)| {
                    matches!(
                        key.as_str(),
                        "OPENCODE_SERVER_PASSWORD" | "OPENCODE_PASSWORD"
                    )
                })
                .map(|(_, value)| value.as_str())
                .find(|value| !value.is_empty());
            if let Some(password) = password {
                options.insert("serverPassword".into(), json!(password));
            }
        }
    } else {
        // Local `opencode serve` spawns a child process that needs the connection's filtered
        // plain env and (when unconfined) bound provider secrets; server passwords stay
        // host-generated so they are never forwarded via `options.env`.
        let mut filtered = filtered_instance_env(spec, env);
        filtered.retain(|k, _| {
            !k.eq_ignore_ascii_case("OPENCODE_SERVER_PASSWORD")
                && !k.eq_ignore_ascii_case("OPENCODE_PASSWORD")
        });
        if !filtered.is_empty() {
            options.insert("env".into(), json!(filtered));
        }
    }
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = &spec.effort {
        options.insert("effort".into(), json!(effort));
    }
    if let Some(url) = &spec.mcp_url {
        options.insert("mcpUrl".into(), json!(url));
    }
    if let Some(raw) = spec
        .options
        .get("disabledSkills")
        .or_else(|| spec.options.get("disabled_skills"))
    {
        let skills: Vec<String> = serde_json::from_str::<Vec<String>>(raw)
            .ok()
            .unwrap_or_else(|| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            });
        if !skills.is_empty() {
            options.insert("disabledSkills".into(), json!(skills));
        }
    }
    let opt = &spec.options;
    let disable_bg = spec.crew_task.is_none()
        && !spec.is_channel_bot()
        && opt
            .get("disableBackgroundCompaction")
            .or_else(|| opt.get("disable_background_compaction"))
            .is_some_and(|value| matches!(value.as_str(), "1" | "true"));
    options.insert("disableBackgroundCompaction".into(), json!(disable_bg));
    Value::Object(options)
}
/// Base Pi `open` options without per-run selection or MCP extension fields, used when
/// opening an ephemeral Pi session for idle control requests (`rollback`, `fork`).
pub fn pi_launch(program: &str, args: &[String]) -> Result<Value> {
    let mut options = Map::new();
    options.insert("piPath".into(), json!(program));
    // The host checks them (it refuses `--mode`, `--session` and the rest it owns) and adds them last.
    if !args.is_empty() {
        crate::agents::engines::pi_args::check(args)?;
        options.insert("args".into(), json!(args));
    }
    Ok(Value::Object(options))
}
/// Pi: the person's own `pi` program, runtime approval mode, optional service tier, and the
/// model (`provider/model`) and thinking level its session applies. A run with an MCP endpoint
/// also carries Orbyn's own extension (`pi_extension`): its path, the hash the host checks
/// before every launch, and the path of the file that holds the endpoint. Failing to write them
/// fails the run: Pi would otherwise lack the tools the run's prompt names.
pub fn pi(spec: &RunSpec, program: &str, args: &[String], env: &InstanceEnv) -> Result<Value> {
    let Value::Object(mut options) = pi_launch(program, args)? else {
        unreachable!("pi_launch always returns an object");
    };
    options.insert(
        "runtimeMode".into(),
        json!(super::pi_one_shot::runtime_mode(spec.mode)),
    );
    if let Some(tier) = super::pi_one_shot::service_tier(spec) {
        options.insert("serviceTier".into(), json!(tier));
    }
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = &spec.effort {
        options.insert("effort".into(), json!(effort));
    }
    let extension =
        super::pi_extension::PiExtension::install(&spec.run_dir, spec.mcp_url.as_deref())?;
    if let Value::Object(fields) = extension.fields() {
        options.extend(fields);
    }
    let filtered = filtered_instance_env(spec, env);
    if !filtered.is_empty() {
        options.insert("env".into(), json!(filtered));
    }
    Ok(Value::Object(options))
}
/// ACP: the agent the core resolved, the turn's model, effort and mode, and the run's MCP
/// servers. Policy stays in Rust: no autopilot value is ever sent, and the host's own
/// session rules decide the rest.
pub fn acp(spec: &RunSpec, agent: &HostAcpAgent) -> Result<Value> {
    let mut agent = agent.clone();
    let family = agent.known.map_or(agent.id.as_str(), |known| known.id);
    let mode_env = crate::agents::engines::known::mode_env(family, spec.mode);
    if !mode_env.is_empty() {
        crate::agents::agent_access::merge_env(
            &mut agent.env,
            mode_env
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        );
    }
    crate::agents::agent_access::merge_env(&mut agent.env, crate::agents::agent_access::env(spec));
    let mut options = Map::new();
    // A confined worker's ACP agent receives plain settings only; bound secrets were
    // moved to the agent's secret environment and are omitted here.
    options.insert("agent".into(), agent.json_for(spec.confine.is_none())?);
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = &spec.effort {
        options.insert("effort".into(), json!(effort));
    }
    if family == "antigravity" {
        let mode = crate::agents::driver::acp::antigravity_host_wire_mode(
            spec.options
                .get(crate::agents::selection::MODE)
                .map(String::as_str),
            spec.mode,
        );
        options.insert("mode".into(), json!(mode));
    } else if let Some(mode) = spec
        .options
        .get(crate::agents::selection::MODE)
        .or_else(|| spec.options.get("config:mode"))
    {
        options.insert("mode".into(), json!(mode));
    }
    options.insert(
        "mcpServers".into(),
        host_mcp_servers(spec.mcp_url.as_deref(), &spec.run_dir),
    );
    Ok(Value::Object(options))
}
/// The MCP servers an ACP `open` over the engine host carries (stdio bridge, else HTTP fallback).
fn host_mcp_servers(url: Option<&str>, run_dir: &std::path::Path) -> Value {
    let Some(url) = url else {
        return json!([]);
    };
    if let Some(program) = crate::agents::acp_mcp_bridge::bridge_program()
        && let Ok(file) = crate::agents::acp_mcp_bridge::write_endpoint(run_dir, url)
    {
        return json!([crate::agents::acp_mcp_bridge::stdio_server(&program, &file)]);
    }
    let name = crate::agents::driver::MCP_SERVER_NAME;
    json!([{"type":"http","name":name,"url":url,"headers":[]}])
}
#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
#[cfg(test)]
mod claude_parity_tests {
    use std::path::PathBuf;

    use orbyn_contracts::PermissionMode;
    use serde_json::json;

    use super::{ClaudeAccountOptions, claude_with};
    use crate::agents::driver::host::support::run_spec;
    use crate::agents::selection::FAST_MODE;

    #[test]
    fn claude_with_plumbs_settings_agents_local_skills_and_env() {
        let dir = crate::testing::TempDir::new();
        let library = dir.path().join("lib");
        let cwd = dir.path().join("app");
        let local_skills = dir.path().join("local-skills");
        let cfg = dir.path().join("claude-cfg");
        std::fs::create_dir_all(library.join(".claude/agents")).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&local_skills).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(
            library.join(".claude/agents/reviewer.md"),
            "---\nname: reviewer\ndescription: Reviews code\n---\nCheck diffs.\n",
        )
        .unwrap();

        let task_id = format!("sha256:{}", "a".repeat(64));
        let mut spec = run_spec();
        spec.cwd = cwd.clone();
        spec.checkout = cwd;
        spec.library = library.clone();
        spec.local_skills = Some(local_skills.clone());
        spec.crew_task = Some(task_id.clone());
        spec.options.insert(FAST_MODE.into(), "on".into());

        let options = claude_with(
            &spec,
            None,
            true,
            Some(250_000),
            ClaudeAccountOptions {
                config_dir: Some(&cfg),
                ..Default::default()
            },
        );
        let sdk = &options["sdk"];

        assert_eq!(sdk["settings"]["fastMode"], true);
        assert_eq!(sdk["settings"]["autoCompactWindow"], 250_000);
        assert_eq!(sdk["settings"]["disableAllHooks"], true);
        assert!(sdk["settings"]["permissions"]["ask"].is_array());
        assert_eq!(sdk["agents"]["reviewer"]["description"], "Reviews code");
        assert_eq!(sdk["additionalDirectories"], json!([library, local_skills]));
        assert_eq!(
            sdk["env"]["GIT_AUTHOR_EMAIL"],
            format!("worker+{task_id}@orbyn.invalid")
        );
        if std::env::var_os("CLAUDE_CODE_ENABLE_TODO_TOOLS").is_none() {
            assert_eq!(sdk["env"]["CLAUDE_CODE_ENABLE_TODO_TOOLS"], "1");
        }
    }

    #[test]
    fn claude_with_keeps_ultracode_native_and_omits_ultrathink_effort() {
        let dir = crate::testing::TempDir::new();
        let mut spec = run_spec();
        spec.cwd = dir.path().to_path_buf();

        spec.effort = Some("ultracode".into());
        let opts = claude_with(
            &spec,
            None,
            false,
            None,
            ClaudeAccountOptions {
                config_dir: Some(dir.path()),
                ..Default::default()
            },
        );
        assert_eq!(
            opts["sdk"]["effort"], "ultracode",
            "ultracode stays a native effort value; it is never silently mapped to xhigh"
        );

        spec.effort = Some("ultrathink".into());
        let opts = claude_with(
            &spec,
            None,
            false,
            None,
            ClaudeAccountOptions {
                config_dir: Some(dir.path()),
                ..Default::default()
            },
        );
        assert!(opts["sdk"].get("effort").is_none());
    }

    #[test]
    fn claude_with_sets_auto_permission_mode_unless_disabled_in_settings() {
        let dir = crate::testing::TempDir::new();
        let cwd = dir.path().join("repo");
        let cfg = dir.path().join("cfg");
        std::fs::create_dir_all(cwd.join(".claude")).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();

        let mut spec = run_spec();
        spec.cwd = cwd.clone();
        spec.mode = PermissionMode::Auto;

        let enabled = claude_with(
            &spec,
            None,
            false,
            None,
            ClaudeAccountOptions {
                config_dir: Some(&cfg),
                ..Default::default()
            },
        );
        assert_eq!(enabled["sdk"]["permissionMode"], "auto");

        std::fs::write(
            cwd.join(".claude/settings.local.json"),
            r#"{"permissions":{"disableAutoMode":"disable"}}"#,
        )
        .unwrap();
        let disabled = claude_with(
            &spec,
            None,
            false,
            None,
            ClaudeAccountOptions {
                config_dir: Some(&cfg),
                ..Default::default()
            },
        );
        assert_eq!(disabled["sdk"]["permissionMode"], "default");
    }

    #[test]
    fn claude_with_deduplicates_local_skills_and_excludes_cwd() {
        let mut spec = run_spec();
        spec.cwd = PathBuf::from("/workspace/app");
        spec.checkout = PathBuf::from("/workspace/app");
        spec.library = PathBuf::from("/workspace");
        spec.local_skills = Some(PathBuf::from("/workspace/app"));

        let opts = claude_with(&spec, None, false, None, ClaudeAccountOptions::default());
        assert_eq!(opts["sdk"]["additionalDirectories"], json!(["/workspace"]));
    }
}
