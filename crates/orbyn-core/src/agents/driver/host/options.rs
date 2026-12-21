//! What a run asks the host for, in each family's own shape (the protocol keeps `options`
//! family-shaped on purpose, so one SDK's vocabulary never leaks into another's).

use serde_json::{Map, Value, json};

use super::acp::HostAcpAgent;
use crate::agents::driver::{InstanceEnv, RunSpec};
use crate::agents::engines::instances::is_endpoint_env_key;
use crate::error::Result;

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
    filtered_instance_env_for(instance_env, spec.confine.is_some())
}

fn filtered_instance_env_for(
    instance_env: &InstanceEnv,
    confined: bool,
) -> std::collections::BTreeMap<String, String> {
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

/// The same endpoint-safe environment for a hosted request that carries no run (`models`,
/// `limits`, one-shot): there is no confinement to withhold secrets for.
pub(super) fn filtered_host_instance_env(
    instance_env: &InstanceEnv,
) -> std::collections::BTreeMap<String, String> {
    filtered_instance_env_for(instance_env, false)
}

/// The filtered environment for a local OpenCode request: server password variables stay
/// host-generated and never travel through `options.env`.
pub(super) fn filtered_opencode_host_env(
    instance_env: &InstanceEnv,
) -> std::collections::BTreeMap<String, String> {
    let mut env = filtered_host_instance_env(instance_env);
    strip_opencode_passwords(&mut env);
    env
}

pub(super) fn strip_opencode_passwords(env: &mut std::collections::BTreeMap<String, String>) {
    env.retain(|key, _| {
        !key.eq_ignore_ascii_case("OPENCODE_SERVER_PASSWORD")
            && !key.eq_ignore_ascii_case("OPENCODE_PASSWORD")
    });
}

/// Adds a filtered environment to a hosted request as `options.env` when non-empty.
pub(super) fn insert_env_options(
    fields: &mut Map<String, Value>,
    env: std::collections::BTreeMap<String, String>,
) {
    if !env.is_empty() {
        fields.insert("options".into(), json!({ "env": env }));
    }
}

pub(super) fn with_env_options(
    mut fields: Map<String, Value>,
    env: std::collections::BTreeMap<String, String>,
) -> Map<String, Value> {
    insert_env_options(&mut fields, env);
    fields
}

/// Adds the connection's filtered environment to a hosted request with no run.
pub(super) fn insert_host_env(fields: &mut Map<String, Value>, instance_env: &InstanceEnv) {
    insert_env_options(fields, filtered_host_instance_env(instance_env));
}

/// The connection's endpoint-safe plain environment and bound secrets for the inner ACP
/// driver's probe and native-session paths; `AcpDriver` withholds the secrets when confined.
type EnvPairs = Vec<(String, String)>;

pub(super) fn filtered_launch(instance_env: &InstanceEnv) -> (EnvPairs, EnvPairs) {
    let clean = |pairs: &[(String, String)]| -> EnvPairs {
        pairs
            .iter()
            .filter(|(key, _)| !is_endpoint_env_key(key))
            .cloned()
            .collect()
    };
    (clean(&instance_env.plain), clean(&instance_env.secrets))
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
        strip_opencode_passwords(&mut filtered);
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
    let mut filtered = filtered_instance_env(spec, env);
    let forge = crate::agents::driver::forge_env::prepare_run_forge_env(
        &spec.run_dir,
        spec.forge_identity.as_ref(),
    )?;
    if spec.forge_identity.is_some() {
        filtered.retain(|k, _| {
            !crate::source_control::forge::auth_context::AMBIENT_GITHUB_ENV_VARS
                .iter()
                .any(|s| k.eq_ignore_ascii_case(s))
        });
        for (k, v) in forge {
            filtered.insert(k, v);
        }
    }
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
    let forge = crate::agents::driver::forge_env::prepare_run_forge_env(
        &spec.run_dir,
        spec.forge_identity.as_ref(),
    )?;
    if spec.forge_identity.is_some() {
        agent.env.retain(|(k, _)| {
            !crate::source_control::forge::auth_context::AMBIENT_GITHUB_ENV_VARS
                .iter()
                .any(|s| k.eq_ignore_ascii_case(s))
        });
        crate::agents::agent_access::merge_env(&mut agent.env, forge);
    }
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
