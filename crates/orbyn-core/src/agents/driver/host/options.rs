//! What a run asks the host for, in each family's own shape (the protocol keeps `options`
//! family-shaped on purpose, so one SDK's vocabulary never leaks into another's).

use std::path::Path;

use serde_json::{Map, Value, json};

use super::acp::HostAcpAgent;
use crate::agents::driver::{MCP_SERVER_NAME, RunSpec};
use crate::error::Result;

/// Claude: the Agent SDK's `query()` options under `sdk`, and the person's own `claude` path.
/// The permission mode is never one that skips asking: every tool the SDK is unsure about
/// reaches the core as a `permission` frame.
pub fn claude(spec: &RunSpec, claude_path: Option<&Path>) -> Value {
    let mut sdk = Map::new();
    sdk.insert("permissionMode".into(), json!("default"));
    // The CLI driver loads every settings source, so the checkout's CLAUDE.md and skills work.
    sdk.insert("settingSources".into(), json!(["user", "project", "local"]));
    if let Some(model) = &spec.model {
        sdk.insert("model".into(), json!(model));
    }
    if let Some(effort) = &spec.effort {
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
    // The checkout is the start folder; the library comes in for its skills, as `--add-dir` does.
    let extra: Vec<&Path> = [&spec.checkout, &spec.library]
        .into_iter()
        .map(std::path::PathBuf::as_path)
        .filter(|dir| *dir != spec.cwd)
        .collect();
    let mut extra_dirs: Vec<&Path> = Vec::new();
    for dir in extra {
        if !extra_dirs.contains(&dir) {
            extra_dirs.push(dir);
        }
    }
    if !extra_dirs.is_empty() {
        sdk.insert("additionalDirectories".into(), json!(extra_dirs));
    }
    let agent = crate::agents::agent_access::env(spec);
    if !agent.is_empty() {
        sdk.insert(
            "env".into(),
            json!(
                agent
                    .into_iter()
                    .collect::<std::collections::BTreeMap<_, _>>()
            ),
        );
    }
    let mut options = Map::new();
    options.insert("sdk".into(), Value::Object(sdk));
    if let Some(path) = claude_path {
        options.insert("claudePath".into(), json!(path));
    }
    Value::Object(options)
}

/// Cursor: the SDK's `AgentOptions`/`SendOptions` fields this host reads. The model is the
/// SDK's `{id}` selection, mode is `agent`, and the run's MCP endpoint is an HTTP
/// server the host hands to the SDK. There is no context field in the recorded calls, so
/// none is invented here.
pub fn cursor(spec: &RunSpec) -> Value {
    let mut options = Map::new();
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!({ "id": model }));
    }
    options.insert("mode".into(), json!("agent"));
    if let Some(url) = &spec.mcp_url {
        options.insert(
            "mcpServers".into(),
            json!({ (MCP_SERVER_NAME): { "type": "http", "url": url } }),
        );
    }
    Value::Object(options)
}

/// Muse Code: the model id and effort its session and turn start accept. The approval
/// mode is the family's own ask setting, so no mode is sent from here.
pub fn muse(spec: &RunSpec) -> Value {
    let mut options = Map::new();
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = &spec.effort {
        options.insert("effort".into(), json!(effort));
    }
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

/// Pi: the person's own `pi` program, and the model (`provider/model`) and thinking level its session
/// applies. Pi has no approval mode, so no mode is sent. A run with an MCP endpoint also carries Orbyn's own
/// extension (`pi_extension`): its path, the hash the host checks before every launch, and the path of the
/// file that holds the endpoint. Failing to write them fails the run: Pi would otherwise lack the tools the
/// run's prompt names.
pub fn pi(spec: &RunSpec, program: &str, args: &[String]) -> Result<Value> {
    let Value::Object(mut options) = pi_launch(program, args)? else {
        unreachable!("pi_launch always returns an object");
    };
    if let Some(model) = &spec.model {
        options.insert("model".into(), json!(model));
    }
    if let Some(effort) = &spec.effort {
        options.insert("effort".into(), json!(effort));
    }
    if let Some(url) = &spec.mcp_url {
        let extension = super::pi_extension::PiExtension::install(&spec.run_dir, url)?;
        if let Value::Object(fields) = extension.fields() {
            options.extend(fields);
        }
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
    options.insert("agent".into(), agent.json()?);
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
    } else if let Some(mode) = spec.options.get(crate::agents::selection::MODE) {
        options.insert("mode".into(), json!(mode));
    }
    options.insert(
        "mcpServers".into(),
        crate::agents::driver::acp::host_mcp_servers(spec.mcp_url.as_deref(), &spec.run_dir),
    );
    Ok(Value::Object(options))
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;

#[cfg(test)]
mod antigravity_host_tests {
    use orbyn_contracts::PermissionMode;

    use super::acp;
    use crate::agents::driver::host::HostAcpAgent;
    use crate::agents::driver::host::support::run_spec;
    use crate::agents::engines::known::known_engine;

    #[test]
    fn antigravity_host_options_never_send_yolo_or_auto_edit() {
        let known = known_engine("antigravity").unwrap();
        let mut engine = known.as_custom();
        engine.target = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let agent = HostAcpAgent::for_engine(&engine, Some(known));
        let mut spec = run_spec();
        spec.mode = PermissionMode::FullAccess;
        spec.options.insert("mode".into(), "yolo".into());
        assert_eq!(acp(&spec, &agent).unwrap()["mode"], "default");
        spec.options.clear();
        spec.mode = PermissionMode::Auto;
        assert_eq!(acp(&spec, &agent).unwrap()["mode"], "auto");
    }
}
